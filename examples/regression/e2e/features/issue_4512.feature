@check_issue_4512
Feature: Check that issue 4512 does not reappear

	Scenario: Attributes spread onto an erased view stay up to date
		Given I load the path /4512
		When I wait 500ms
		And I click the button target
		Then I see the result is the string 0 [title 0]
		When I click the button rerender
		And I click the button target
		Then I see the result is the string 1 []
		When I click the button rerender
		And I click the button target
		Then I see the result is the string 2 [title 2]
