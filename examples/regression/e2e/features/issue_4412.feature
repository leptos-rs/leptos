@check_issue_4412
Feature: Check that issue 4412 does not reappear

	Scenario: A custom element is kept when it is rebuilt with the same tag
		Given I load the path /4412
		When I wait 500ms
		And I click the button mark
		And I click the button rerender
		And I click the button read
		Then I see the result is the string my-first kept

	Scenario: A custom element is replaced when its tag changes
		Given I load the path /4412
		When I wait 500ms
		And I click the button mark
		And I click the button switch
		And I click the button read
		Then I see the result is the string my-second new
