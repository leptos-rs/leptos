@check_issue_5081
Feature: Check that issue 5081 does not reappear

	Scenario: A popover stays open when the view around it is rebuilt
		Given I load the path /5081
		When I wait 500ms
		And I click the button open
		And I click the button increment
		Then I see the result is the string 1
